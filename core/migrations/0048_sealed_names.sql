ALTER TABLE api_keys
    ADD COLUMN name_sealed bytea,
    DROP CONSTRAINT api_keys_name_check,
    ADD CONSTRAINT api_keys_name_check
        CHECK ((name_sealed IS NULL AND char_length(name) BETWEEN 1 AND 64)
               OR (name_sealed IS NOT NULL AND name = '' AND substr(name_sealed, 1, 4) = '\x44585331'::bytea
                   AND octet_length(name_sealed) BETWEEN 111 AND 319)) NOT VALID;

ALTER TABLE collections
    ADD COLUMN title_sealed       bytea,
    ADD COLUMN description_sealed bytea,
    ADD COLUMN seal_v             integer NOT NULL DEFAULT 0,
    DROP CONSTRAINT collections_title_check,
    ADD CONSTRAINT collections_title_check
        CHECK ((title_sealed IS NULL AND char_length(title) BETWEEN 1 AND 120)
               OR (title_sealed IS NOT NULL AND title = '' AND substr(title_sealed, 1, 4) = '\x44585331'::bytea
                   AND octet_length(title_sealed) BETWEEN 111 AND 543)) NOT VALID,
    ADD CONSTRAINT collections_description_sealed
        CHECK (description_sealed IS NULL OR (description = '' AND substr(description_sealed, 1, 4) = '\x44585331'::bytea
                                              AND octet_length(description_sealed) BETWEEN 111 AND 4143)) NOT VALID,
    ADD CONSTRAINT collections_seal_v CHECK (seal_v >= 0) NOT VALID;

ALTER TABLE collection_items
    ADD COLUMN note_sealed bytea,
    ADD CONSTRAINT collection_items_note_sealed
        CHECK (note_sealed IS NULL OR (note = '' AND substr(note_sealed, 1, 4) = '\x44585331'::bytea
                                       AND octet_length(note_sealed) BETWEEN 111 AND 879)) NOT VALID;

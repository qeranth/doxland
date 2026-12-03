ALTER TABLE api_keys VALIDATE CONSTRAINT api_keys_name_check;
ALTER TABLE collections
    VALIDATE CONSTRAINT collections_title_check,
    VALIDATE CONSTRAINT collections_description_sealed,
    VALIDATE CONSTRAINT collections_seal_v;
ALTER TABLE collection_items VALIDATE CONSTRAINT collection_items_note_sealed;

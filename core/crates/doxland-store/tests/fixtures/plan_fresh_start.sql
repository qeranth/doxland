DELETE FROM search_index WHERE paste_id IN
    (SELECT id FROM pastes WHERE legacy_until IS NOT NULL);
DELETE FROM discovery WHERE paste_id IN
    (SELECT id FROM pastes WHERE legacy_until IS NOT NULL);
UPDATE pastes SET encrypted = true, syntax = 'text', syntax_detected = false, kind = NULL,
       display = 'auto', search_tsv = NULL, search_config = 'simple', title_tag = NULL,
       legacy_until = NULL, password_hash = NULL
WHERE legacy_until IS NOT NULL
  AND (visibility <> 'public' OR burn_after_read OR max_views IS NOT NULL);
UPDATE pastes SET legacy_until = NULL, password_hash = NULL
WHERE legacy_until IS NOT NULL OR password_hash IS NOT NULL;

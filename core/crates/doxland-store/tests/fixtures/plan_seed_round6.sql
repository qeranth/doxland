UPDATE pastes
SET title_tag = decode(lpad(to_hex(hashtextextended(id, 1)), 64, '0'), 'hex')
WHERE status <> 'deleted';

UPDATE scan_verdicts v SET title_tag = p.title_tag
FROM pastes p
WHERE p.id = v.paste_id AND v.ruleset = '2026.11.3' AND p.title_tag IS NOT NULL;

UPDATE blobs
SET block_tag = decode(lpad(to_hex(hashtextextended(encode(hash, 'hex'), 2)), 64, '0'), 'hex')
WHERE sealed;

INSERT INTO search_index (paste_id, search_v, search_config, body, title, grams, created_at)
SELECT p.id, 1, p.search_config,
       ARRAY(SELECT DISTINCT (abs(hashtextextended(p.id, g)) % 50000)::int8
             FROM generate_series(1, 40) AS g ORDER BY 1),
       ARRAY(SELECT DISTINCT (abs(hashtextextended(p.id, 100 + g)) % 50000)::int8
             FROM generate_series(1, 4) AS g ORDER BY 1),
       ARRAY(SELECT DISTINCT (abs(hashtextextended(p.id, 200 + g)) % 50000)::int8
             FROM generate_series(1, 12) AS g ORDER BY 1),
       p.created_at
FROM pastes p
WHERE p.search_tsv IS NOT NULL;

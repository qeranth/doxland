UPDATE pastes p SET kind = (ARRAY['text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art'])[1 + substr(p.id, 2)::int % 8],
       lang = (ARRAY['en', 'tr', 'de', 'und', 'ja', 'ar', 'ru'])[1 + substr(p.id, 2)::int % 7],
       dir = CASE WHEN substr(p.id, 2)::int % 7 = 5 THEN 'rtl' ELSE 'ltr' END,
       intel_engine = 1 + substr(p.id, 2)::int % 2,
       syntax_detected = p.syntax <> 'text' AND substr(p.id, 2)::int % 4 = 0,
       display = CASE WHEN p.syntax <> 'text' AND substr(p.id, 2)::int % 4 = 1 THEN 'code'
                      WHEN p.syntax = 'text' AND substr(p.id, 2)::int % 9 = 2 THEN 'text' ELSE 'auto' END
WHERE NOT p.encrypted AND p.status <> 'deleted' AND substr(p.id, 2)::int % 100 <> 3;

UPDATE pastes p SET search_config = (ARRAY['english', 'turkish', 'german', 'simple', 'simple', 'arabic', 'russian'])[1 + substr(p.id, 2)::int % 7]
WHERE p.search_tsv IS NOT NULL AND p.kind IS NOT NULL;

INSERT INTO blob_intel (blob_hash, engine, kind, confidence, lang, lang_confidence, script, dir, code_lang, stats,
                        observations, degraded, computed_at)
SELECT sha256(convert_to('blob' || g.n, 'UTF8')), e.engine,
       (ARRAY['text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art'])[1 + g.n % 8], 80,
       (ARRAY['en', 'tr', 'de', 'und', 'ja', 'ar', 'ru'])[1 + g.n % 7], 90, 'Latn', 'ltr', 'text',
       jsonb_build_object('bytes', 100, 'chars', 100, 'words', 20, 'lines', 3, 'cjk_chars', 0, 'reading_seconds', 6),
       jsonb_build_object('bom', false, 'line_endings', 'lf', 'final_newline', true, 'tabs', 0, 'trailing_spaces', 0,
                          'invisible', 0, 'invisible_line', NULL, 'bidi', 0, 'bidi_line', NULL, 'controls', 0,
                          'controls_line', NULL),
       CASE WHEN g.n % 97 = 0 THEN 'size' END, now() - make_interval(mins => g.n)
FROM generate_series(1, 40000) AS g(n)
CROSS JOIN LATERAL (SELECT 1 AS engine UNION ALL SELECT 2 WHERE g.n % 2 = 0) AS e;

UPDATE pastes SET created_at = created_at - interval '90 days' WHERE substr(id, 2)::int > 20000;

ANALYZE pastes, blob_intel;

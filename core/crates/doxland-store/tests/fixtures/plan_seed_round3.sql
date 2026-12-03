UPDATE pastes p SET revision = 1 + (substr(p.id, 2)::int % 4),
       updated_at = p.created_at + interval '1 hour',
       revision_changes = ARRAY['content']::text[],
       revision_message = 'edit ' || substr(p.id, 2)::int
WHERE p.owner_id IS NOT NULL AND p.status IN ('active', 'hidden') AND NOT p.burn_after_read
  AND substr(p.id, 2)::int % 13 = 0 AND substr(p.id, 2)::int % 4 > 0;

INSERT INTO paste_revisions (paste_id, rev, blob_hash, title, syntax, visibility, size_bytes, line_count,
                             changes, message, created_at, superseded_at, removed_at, removed_by)
SELECT p.id, r.rev,
       CASE WHEN r.gone THEN NULL ELSE sha256(convert_to('blob' || (1 + (substr(p.id, 2)::int + r.rev) % 39999), 'UTF8')) END,
       CASE WHEN r.gone THEN '' ELSE 'old title ' || r.rev END,
       p.syntax, p.visibility,
       CASE WHEN r.gone THEN 0 ELSE 100 + r.rev END,
       CASE WHEN r.gone THEN 0 ELSE r.rev END,
       CASE WHEN r.rev = 1 THEN ARRAY['created']::text[] ELSE ARRAY['content']::text[] END,
       '', p.created_at + make_interval(mins => r.rev), p.created_at + make_interval(mins => r.rev + 1),
       CASE WHEN r.gone THEN p.created_at + interval '2 hours' END,
       CASE WHEN r.gone THEN 'owner' END
FROM pastes p
CROSS JOIN LATERAL (SELECT g.rev, g.rev = 2 AND substr(p.id, 2)::int % 3 = 0 AS gone
                    FROM generate_series(1, p.revision - 1) AS g(rev)) AS r
WHERE p.revision > 1;

UPDATE pastes SET forked_from = 'P' || lpad((1 + (substr(id, 2)::int * 17) % 199999)::text, 11, '0'),
       forked_from_rev = 1
WHERE substr(id, 2)::int % 7 = 3 AND status <> 'deleted';
UPDATE pastes SET forked_from = NULL, forked_from_rev = NULL WHERE forked_from = id;

UPDATE pastes SET consumed_at = created_at + interval '1 minute'
WHERE burn_after_read AND status = 'active' AND substr(id, 2)::int % 2 = 0;

UPDATE pastes SET max_views = 5, views_consumed = substr(id, 2)::int % 5, comments_enabled = false,
       search_tsv = NULL, revision = 1, updated_at = NULL, revision_changes = ARRAY['created']::text[],
       revision_message = '', encrypted = true, syntax = 'text', syntax_detected = false, kind = NULL,
       display = 'auto'
WHERE substr(id, 2)::int % 59 = 0 AND NOT burn_after_read AND status <> 'deleted' AND purpose IS NULL
  AND NOT EXISTS (SELECT 1 FROM paste_revisions r WHERE r.paste_id = pastes.id);
UPDATE pastes SET views_consumed = 5, consumed_at = created_at + interval '2 minutes'
WHERE max_views IS NOT NULL AND substr(id, 2)::int % 3 = 0;

INSERT INTO collections (id, owner_id, owner_name, title, description, visibility, status, created_at,
                         updated_at, status_changed_at)
SELECT 'C' || lpad(g.n::text, 11, '0'), o.id, o.name, 'collection ' || g.n, 'about ' || g.n,
       CASE WHEN g.n % 3 = 0 THEN 'unlisted' WHEN g.n % 7 = 0 THEN 'private' ELSE 'public' END,
       CASE WHEN g.n % 50 = 0 THEN 'hidden' ELSE 'active' END,
       now() - make_interval(hours => g.n), now() - make_interval(mins => g.n),
       CASE WHEN g.n % 50 = 0 THEN now() - make_interval(mins => g.n) END
FROM generate_series(1, 5000) AS g(n)
JOIN seed_owners o ON o.idx = 1 + g.n % 2000;

INSERT INTO collection_items (collection_id, paste_id, position, note)
SELECT 'C' || lpad(c.n::text, 11, '0'), 'P' || lpad((1 + (c.n * 37 + i.k * 101) % 200000)::text, 11, '0'),
       i.k, CASE WHEN i.k % 4 = 0 THEN 'note ' || i.k ELSE '' END
FROM generate_series(1, 5000) AS c(n) CROSS JOIN generate_series(1, 20) AS i(k)
ON CONFLICT (collection_id, paste_id) DO NOTHING;

INSERT INTO bookmarks (user_id, paste_id, created_at)
SELECT o.id, 'P' || lpad((1 + (o.idx * 53 + b.k * 389) % 200000)::text, 11, '0'),
       now() - make_interval(mins => b.k * 7 + o.idx)
FROM seed_owners o CROSS JOIN generate_series(1, 50) AS b(k)
ON CONFLICT (user_id, paste_id) DO NOTHING;

INSERT INTO paste_uniques (paste_id, day, uniques)
SELECT 'P' || lpad((g.n * 4)::text, 11, '0'), (now() AT TIME ZONE 'UTC')::date - d.d, 1 + (g.n + d.d) % 500
FROM generate_series(1, 50000) AS g(n) CROSS JOIN generate_series(0, 3) AS d(d);

INSERT INTO paste_uniques (paste_id, day, uniques)
SELECT 'P' || lpad((g.n * 4)::text, 11, '0'), (now() AT TIME ZONE 'UTC')::date - 10 - d.d, 3
FROM generate_series(1, 5000) AS g(n) CROSS JOIN generate_series(0, 20) AS d(d);

INSERT INTO trending (rank, paste_id, score, uniques, computed_at)
SELECT g.n, 'P' || lpad((g.n * 40)::text, 11, '0'), 1000 - g.n, 100, now()
FROM generate_series(1, 100) AS g(n);

INSERT INTO daily_stats (day, pastes, public_pastes, computed_at)
SELECT (now() AT TIME ZONE 'UTC')::date - g.n, 500 + g.n, 300, now() FROM generate_series(0, 420) AS g(n);

INSERT INTO daily_syntax_stats (day, syntax, pastes)
SELECT (now() AT TIME ZONE 'UTC')::date - g.n, s.syntax, 10 + g.n % 7
FROM generate_series(0, 420) AS g(n)
CROSS JOIN unnest(ARRAY['text', 'python', 'rust', 'go', 'sql', 'bash']) AS s(syntax);

INSERT INTO appeals (paste_id, owner_id, owner_name, against_status, against_changed_at, reason, status,
                     created_at, decided_at, decided_by, decided_by_name, decision_note)
SELECT p.id, p.owner_id, p.owner_name, p.status, p.status_changed_at, 'please review paste ' || p.id,
       s.status, p.status_changed_at + interval '1 hour',
       CASE WHEN s.status <> 'open' THEN p.status_changed_at + interval '2 hours' END,
       CASE WHEN s.status IN ('granted', 'denied') THEN '00000000-0000-7000-8000-000000000001'::uuid END,
       CASE WHEN s.status IN ('granted', 'denied') THEN 'user_1' END,
       CASE WHEN s.status = 'denied' THEN 'rules apply' ELSE '' END
FROM pastes p
CROSS JOIN LATERAL (SELECT (ARRAY['open', 'granted', 'denied', 'closed'])[1 + substr(p.id, 2)::int % 4] AS status) AS s
WHERE p.owner_id IS NOT NULL AND p.status IN ('hidden', 'removed');

INSERT INTO mod_notes (target_type, target_id, author_id, author_name, body, created_at, deleted_at, deleted_by)
SELECT 'paste', 'P' || lpad((1 + (g.n * 13) % 200000)::text, 11, '0'),
       '00000000-0000-7000-8000-000000000001'::uuid, 'user_1', 'note ' || g.n, now() - make_interval(mins => g.n),
       CASE WHEN g.n % 10 = 0 THEN now() - make_interval(days => g.n % 60) END,
       CASE WHEN g.n % 10 = 0 THEN '00000000-0000-7000-8000-000000000001'::uuid END
FROM generate_series(1, 20000) AS g(n);

INSERT INTO reports (collection_id, reason, details, reporter_id, status, created_at)
SELECT 'C' || lpad((1 + g.n % 5000)::text, 11, '0'), 'personal_data', 'collection ' || g.n,
       ('00000000-0000-7000-8000-' || lpad(to_hex(1 + g.n % 2000), 12, '0'))::uuid,
       'open', now() - make_interval(mins => g.n)
FROM generate_series(1, 3000) AS g(n)
ON CONFLICT DO NOTHING;

UPDATE reports SET review_token_sealed = decode('44585331' || repeat('ab', 116), 'hex')
WHERE status = 'open' AND paste_id IS NOT NULL AND substr(paste_id, 2)::int % 2 = 0;

ANALYZE pastes, paste_revisions, collections, collection_items, bookmarks, paste_uniques, trending,
    daily_stats, daily_syntax_stats, appeals, mod_notes, reports;

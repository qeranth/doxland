CREATE TEMPORARY TABLE seed_accounts AS
SELECT g.n AS idx, ('00000000-0000-7000-8000-' || lpad(to_hex(g.n), 12, '0'))::uuid AS id
FROM generate_series(1, 60000) AS g(n);

INSERT INTO user_ranks (user_id, rank, version, changed_at, applied_at)
SELECT a.id, (ARRAY['none', 'rich', 'elite', 'none'])[1 + a.idx % 4], 1 + a.idx % 5,
       now() - make_interval(mins => a.idx), now() - make_interval(mins => a.idx)
FROM seed_accounts a;

INSERT INTO channel_feed (paste_id, user_id, cause, created_at)
SELECT CASE WHEN n % 10 = 0 THEN NULL ELSE 'P' || lpad((1 + (n * 7) % 200000)::text, 11, '0') END,
       CASE WHEN n % 10 = 0 THEN ('00000000-0000-7000-8000-' || lpad(to_hex(1 + n % 2000), 12, '0'))::uuid END,
       CASE WHEN n % 10 = 0 THEN (ARRAY['rank', 'ban', 'restriction'])[1 + n % 3]
            ELSE (ARRAY['created', 'edited', 'status', 'deleted', 'flag', 'verdict', 'report', 'suppression'])[1 + n % 8] END,
       now() - make_interval(secs => (300000 - n) * 3)
FROM generate_series(1, 300000) AS n;

INSERT INTO scan_verdicts (paste_id, blob_hash, title_tag, ruleset, revision, outcome, findings, families, scanned_at)
SELECT p.id, p.blob_hash, sha256(convert_to(p.title, 'UTF8')), '2026.11.3', p.revision,
       CASE WHEN substr(p.id, 2)::int % 9 = 0 THEN 'flagged' ELSE 'clean' END,
       CASE WHEN substr(p.id, 2)::int % 9 = 0 THEN 1 ELSE 0 END,
       ARRAY['secret', 'link', 'spam', 'pii', 'title'], p.created_at + interval '1 minute'
FROM pastes p WHERE p.blob_hash IS NOT NULL AND NOT p.encrypted;

INSERT INTO scan_verdicts (paste_id, blob_hash, title_tag, ruleset, revision, outcome, findings, families, scanned_at)
SELECT p.id, p.blob_hash, sha256(convert_to('older ' || p.title, 'UTF8')), '2026.11.2', 1, 'incomplete', 0,
       ARRAY['secret', 'link'], p.created_at
FROM pastes p WHERE p.blob_hash IS NOT NULL AND NOT p.encrypted AND substr(p.id, 2)::int % 3 = 0;

INSERT INTO pastes (id, owner_id, owner_name, title, syntax, visibility, status, comments_enabled, blob_hash,
                    size_bytes, line_count, display, purpose, created_at)
SELECT 'Q' || lpad(o.idx::text, 11, '0'), o.id, o.name, '', 'text', 'unlisted', 'active', false,
       sha256(convert_to('blob' || (1 + o.idx % 39999), 'UTF8')), 100 + o.idx % 1900, 1, 'text', 'bio',
       now() - make_interval(hours => o.idx)
FROM seed_owners o;

UPDATE blobs b SET refcount = b.refcount + c.n, zero_since = NULL
FROM (SELECT blob_hash, count(*)::int4 AS n FROM pastes WHERE purpose = 'bio' GROUP BY blob_hash) AS c
WHERE b.hash = c.blob_hash;

INSERT INTO profile_bios (user_id, paste_id, updated_at)
SELECT o.id, 'Q' || lpad(o.idx::text, 11, '0'), now() - make_interval(hours => o.idx)
FROM seed_owners o;

INSERT INTO profile_pins (user_id, paste_id, position, pinned_at)
SELECT x.owner_id, x.id, x.rn, now() - make_interval(mins => x.rn)
FROM (SELECT p.owner_id, p.id, row_number() OVER (PARTITION BY p.owner_id ORDER BY p.created_at DESC)::int2 AS rn
      FROM pastes p WHERE p.owner_id IS NOT NULL AND p.status = 'active' AND p.visibility = 'public'
      AND p.purpose IS NULL) AS x
WHERE x.rn <= 5;

INSERT INTO channel_restrictions (user_id, reason, created_by, created_at, expires_at, lifted_at, lifted_by)
SELECT ('00000000-0000-7000-8000-' || lpad(to_hex(1 + n % 60000), 12, '0'))::uuid, 'flooding the channel',
       '00000000-0000-7000-8000-000000000001'::uuid, now() - make_interval(mins => n),
       CASE WHEN n % 4 = 0 THEN now() - make_interval(mins => n) + interval '7 days' END,
       CASE WHEN n > 500 THEN now() - make_interval(mins => n) + interval '1 hour' END,
       CASE WHEN n > 500 THEN '00000000-0000-7000-8000-000000000001'::uuid END
FROM generate_series(1, 20000) AS n;

INSERT INTO channel_suppressions (paste_id, reason, created_by, created_at)
SELECT 'P' || lpad((1 + (n * 61) % 200000)::text, 11, '0'), 'kept off the channel',
       '00000000-0000-7000-8000-000000000001'::uuid, now() - make_interval(mins => n)
FROM generate_series(1, 3000) AS n;

ANALYZE pastes, blobs, user_ranks, channel_feed, scan_verdicts, profile_bios, profile_pins, channel_restrictions,
        channel_suppressions;

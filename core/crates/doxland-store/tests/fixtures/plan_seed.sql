CREATE TEMPORARY TABLE seed_words (pos integer PRIMARY KEY, word text NOT NULL);
INSERT INTO seed_words (pos, word)
SELECT ordinality - 1, word
FROM unnest(ARRAY[
    'alpha', 'bravo', 'charlie', 'delta', 'echo', 'foxtrot', 'golf', 'hotel', 'india', 'juliet',
    'kilo', 'lima', 'mike', 'november', 'oscar', 'papa', 'quebec', 'romeo', 'sierra', 'tango',
    'uniform', 'victor', 'whiskey', 'xray', 'yankee', 'zulu', 'config', 'deploy', 'docker',
    'kernel', 'python', 'rust', 'golang', 'nginx', 'postgres', 'redis', 'valkey', 'linux',
    'socket', 'thread', 'mutex', 'buffer', 'stream', 'parser', 'lexer', 'token', 'schema',
    'index', 'query', 'cursor', 'backup', 'restore', 'cluster', 'replica', 'shard', 'lease',
    'worker', 'queue', 'cache', 'proxy', 'router', 'handler', 'logger', 'metric', 'trace',
    'span', 'header', 'cookie', 'session', 'csrf', 'nonce', 'cipher', 'digest', 'hash',
    'merkle', 'ledger', 'notes', 'draft', 'recipe', 'poem', 'lyrics', 'chapter', 'outline',
    'snippet', 'example', 'sample', 'output', 'stacktrace', 'panic', 'error', 'warning',
    'istanbul', 'ankara', 'izmir', 'merhaba', 'dünya', 'şehir', 'çay', 'kahve', 'güneş',
    '東京', 'タワー', '世界', '你好', '서울', '안녕하세요', 'ภาษาไทย', 'привет', 'мир', 'مرحبا'
]::text[]) WITH ORDINALITY AS w(word, ordinality);

CREATE TEMPORARY TABLE seed_cjk (pos integer PRIMARY KEY, word text NOT NULL);
INSERT INTO seed_cjk (pos, word)
SELECT ordinality - 1, word
FROM unnest(ARRAY[
    '東京', 'タワー', '世界', '你好', '服务器', '数据库', '日本語', 'テスト', '設定', '서울', '안녕', '데이터',
    'ภาษา', 'ไทย', '配置', '文件'
]::text[]) WITH ORDINALITY AS w(word, ordinality);

CREATE TEMPORARY TABLE seed_owners AS
SELECT g.n AS idx, ('00000000-0000-7000-8000-' || lpad(to_hex(g.n), 12, '0'))::uuid AS id, 'user_' || g.n AS name
FROM generate_series(1, 2000) AS g(n);

INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, data, refcount, zero_since, created_at)
SELECT sha256(convert_to('blob' || n, 'UTF8')), 100 + n % 5000, 64,
       CASE WHEN n % 50 = 0 THEN 'file' ELSE 'inline' END,
       CASE WHEN n % 50 = 0 THEN NULL ELSE decode(repeat('ab', 64), 'hex') END,
       CASE WHEN n % 40 = 0 THEN 0 ELSE 1 + n % 7 END,
       CASE WHEN n % 40 = 0 THEN now() - make_interval(hours => n % 72) END,
       now() - make_interval(mins => n)
FROM generate_series(1, 40000) AS n;

INSERT INTO pastes (id, owner_id, owner_name, title, syntax, visibility, status, tombstone_reason,
                    encrypted, burn_after_read, password_hash, comments_enabled, blob_hash, size_bytes,
                    line_count, views, comment_count, delete_token_hash, creator_ip_hash, search_tsv,
                    created_at, expires_at, status_changed_at)
SELECT s.id, s.owner_id, s.owner_name,
       CASE WHEN s.status = 'deleted' THEN '' ELSE s.title END,
       CASE WHEN s.encrypted THEN 'text' ELSE (ARRAY['text', 'python', 'rust', 'go', 'sql', 'bash'])[1 + s.n % 6] END,
       s.visibility, s.status,
       CASE WHEN s.status = 'deleted' THEN (ARRAY['expired', 'burned', 'owner', 'token', 'purged'])[1 + s.n % 5] END,
       s.encrypted, s.burn, CASE WHEN s.status = 'deleted' THEN NULL ELSE s.password END, NOT s.burn,
       CASE WHEN s.status = 'deleted' THEN NULL ELSE sha256(convert_to('blob' || (1 + s.n % 39999), 'UTF8')) END,
       CASE WHEN s.status = 'deleted' THEN 0 ELSE 100 + s.n % 5000 END,
       CASE WHEN s.status = 'deleted' THEN 0 ELSE 1 + s.n % 300 END,
       s.n % 997, 0,
       CASE WHEN s.owner_id IS NULL AND s.status <> 'deleted' THEN sha256(convert_to('token' || s.n, 'UTF8')) END,
       CASE WHEN s.status <> 'deleted' AND s.n % 2 = 0 THEN substr(sha256(convert_to('ip' || s.n % 5000, 'UTF8')), 1, 16) END,
       CASE WHEN s.status <> 'deleted' AND s.visibility = 'public' AND NOT s.encrypted AND NOT s.burn AND s.password IS NULL
            THEN setweight(to_tsvector('simple', s.title), 'A') || setweight(to_tsvector('simple', s.body), 'B') END,
       s.created_at,
       CASE WHEN s.n % 5 = 0 THEN s.created_at + make_interval(days => 1 + s.n % 400)
            WHEN s.n % 97 = 0 THEN s.created_at + interval '10 minutes' END,
       CASE WHEN s.status <> 'active' THEN s.created_at + interval '1 hour' END
FROM (
    SELECT n,
           'P' || lpad(n::text, 11, '0') AS id,
           CASE WHEN n % 5 < 3 OR n % 10 = 9 THEN o.id END AS owner_id,
           CASE WHEN n % 5 < 3 OR n % 10 = 9 THEN o.name END AS owner_name,
           CASE WHEN n % 11 = 0
                THEN (SELECT string_agg(c.word, '' ORDER BY k) FROM generate_series(0, 1 + n % 3) AS k
                        JOIN seed_cjk c ON c.pos = (n * 7 + k * 5) % 16)
                ELSE (SELECT string_agg(w.word, ' ' ORDER BY k) FROM generate_series(0, 2 + n % 4) AS k
                        JOIN seed_words w ON w.pos = (n * 31 + k * 17 + k * k * 7) % 114) END AS title,
           (SELECT string_agg(w.word, ' ' ORDER BY k) FROM generate_series(0, 24) AS k
              JOIN seed_words w ON w.pos = (n * 13 + k * 29 + k * k * 3) % 114) AS body,
           CASE WHEN n % 10 = 9 THEN 'private' WHEN n % 10 IN (7, 8) THEN 'unlisted' ELSE 'public' END AS visibility,
           CASE WHEN n % 100 < 90 THEN 'active' WHEN n % 100 < 94 THEN 'hidden'
                WHEN n % 100 < 96 THEN 'removed' ELSE 'deleted' END AS status,
           n % 41 = 0 AS encrypted,
           n % 53 = 0 AS burn,
           CASE WHEN n % 37 = 0 THEN '$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2g' END AS password,
           now() - make_interval(secs => n * 13) AS created_at
    FROM generate_series(1, 200000) AS n
    JOIN seed_owners o ON o.idx = 1 + n % 2000
) AS s;

INSERT INTO pins (paste_id, pinned_by)
SELECT id, '00000000-0000-7000-8000-000000000001'::uuid FROM pastes
WHERE status = 'active' AND visibility = 'public' ORDER BY created_at DESC LIMIT 5;

INSERT INTO paste_views (paste_id, day, views)
SELECT 'P' || lpad((1 + n % 200000)::text, 11, '0'), current_date - (n / 200000), 1 + n % 50
FROM generate_series(0, 299999) AS n;

INSERT INTO comments (paste_id, author_id, author_name, body, status, ip_hash, created_at)
SELECT 'P' || lpad((1 + (n * 7) % 200000)::text, 11, '0'), o.id, o.name, 'comment ' || n,
       CASE WHEN n % 20 = 0 THEN 'hidden' ELSE 'visible' END,
       CASE WHEN n % 3 = 0 THEN substr(sha256(convert_to('cip' || n, 'UTF8')), 1, 16) END,
       now() - make_interval(secs => n * 29)
FROM generate_series(1, 100000) AS n
JOIN seed_owners o ON o.idx = 1 + n % 2000;

UPDATE pastes p SET comment_count = c.n
FROM (SELECT paste_id, count(*) AS n FROM comments WHERE status = 'visible' GROUP BY paste_id) AS c
WHERE p.id = c.paste_id;

INSERT INTO reports (paste_id, reason, details, reporter_id, reporter_ip_hash, status, created_at, resolved_at, resolved_by)
SELECT 'P' || lpad((1 + (n * 11) % 200000)::text, 11, '0'),
       (ARRAY['spam', 'malware', 'phishing', 'personal_data', 'copyright', 'harassment', 'illegal', 'other'])[1 + n % 8],
       'details ' || n,
       CASE WHEN n % 2 = 0 THEN ('00000000-0000-7000-8000-' || lpad(to_hex(1 + n % 2000), 12, '0'))::uuid END,
       CASE WHEN n % 2 = 1 THEN substr(sha256(convert_to('rip' || n, 'UTF8')), 1, 16) END,
       CASE WHEN n % 100 < 2 THEN 'open' WHEN n % 100 < 80 THEN 'resolved' ELSE 'dismissed' END,
       now() - make_interval(mins => n * 3),
       CASE WHEN n % 100 >= 2 THEN now() - make_interval(mins => n * 3) + interval '1 hour' END,
       CASE WHEN n % 100 >= 2 THEN '00000000-0000-7000-8000-000000000001'::uuid END
FROM generate_series(1, 40000) AS n;

INSERT INTO scan_flags (paste_id, blob_hash, flag_type, severity, detector, summary, status, created_at, resolved_at, resolved_by)
SELECT 'P' || lpad((1 + (n * 3) % 200000)::text, 11, '0'), sha256(convert_to('blob' || n, 'UTF8')),
       (ARRAY['secret_leak', 'malicious_link', 'spam', 'personal_data'])[1 + n % 4],
       (ARRAY['low', 'medium', 'high', 'critical'])[1 + n % 4], 'detector.d' || (n % 7), 'summary ' || n,
       CASE WHEN n % 100 < 3 THEN 'open' WHEN n % 100 < 40 THEN 'confirmed' ELSE 'dismissed' END,
       now() - make_interval(mins => n * 2),
       CASE WHEN n % 100 >= 3 THEN now() - make_interval(mins => n * 2) + interval '1 hour' END,
       CASE WHEN n % 100 >= 3 THEN '00000000-0000-7000-8000-000000000001'::uuid END
FROM generate_series(1, 40000) AS n;

INSERT INTO blocked_hashes (kind, hash, reason, created_by, created_at)
SELECT CASE WHEN n % 2 = 0 THEN 'exact' ELSE 'normalized' END, sha256(convert_to('blocked' || n, 'UTF8')),
       'reason ' || n, '00000000-0000-7000-8000-000000000001'::uuid, now() - make_interval(mins => n)
FROM generate_series(1, 5000) AS n;

INSERT INTO api_keys (owner_id, owner_name, name, prefix, key_hash, created_at, revoked_at)
SELECT o.id, o.name, 'key ' || n, 'doxland_' || lpad(n::text, 4, '0'), sha256(convert_to('key' || n, 'UTF8')),
       now() - make_interval(mins => n), CASE WHEN n % 3 = 0 THEN now() END
FROM generate_series(1, 9000) AS n
JOIN seed_owners o ON o.idx = 1 + n % 2000;

INSERT INTO banned_actors (kind, subject, reason, created_by, created_at, expires_at, lifted_at, lifted_by)
SELECT 'ip', encode(substr(sha256(convert_to('ban' || n, 'UTF8')), 1, 16), 'hex'), 'reason ' || n,
       '00000000-0000-7000-8000-000000000001'::uuid, now() - make_interval(mins => n),
       CASE WHEN n % 4 = 0 THEN now() + make_interval(days => n % 30 + 1) END,
       CASE WHEN n % 5 = 0 THEN now() END,
       CASE WHEN n % 5 = 0 THEN '00000000-0000-7000-8000-000000000001'::uuid END
FROM generate_series(1, 20000) AS n;

INSERT INTO outbox (event_type, paste_id, payload, created_at, published_at)
SELECT (ARRAY['paste.created', 'paste.deleted', 'paste.updated'])[1 + n % 3],
       'P' || lpad((1 + n % 200000)::text, 11, '0'), '{}'::jsonb,
       now() - make_interval(secs => n * 2),
       CASE WHEN n > 50 THEN now() - make_interval(secs => n * 2) END
FROM generate_series(1, 200000) AS n;

INSERT INTO mod_audit (at, actor_id, actor_name, actor_role, action, target_type, target_id, prev_hash, hash)
SELECT now() - make_interval(mins => n), '00000000-0000-7000-8000-000000000001'::uuid, 'user_1', 'admin',
       'paste.hide', 'paste', 'P' || lpad(n::text, 11, '0'), sha256(convert_to('prev' || n, 'UTF8')),
       sha256(convert_to('audit' || n, 'UTF8'))
FROM generate_series(1, 20000) AS n;

INSERT INTO idempotency_keys (scope, key_hash, fingerprint, paste_id, response, created_at, expires_at)
SELECT 'ip:' || encode(substr(sha256(convert_to('idem' || n % 500, 'UTF8')), 1, 16), 'hex'),
       sha256(convert_to('idemkey' || n, 'UTF8')), sha256(convert_to('fp' || n, 'UTF8')),
       'P' || lpad((1 + (n * 17) % 200000)::text, 11, '0'), '{"paste": {}}'::jsonb,
       now() - make_interval(secs => n * 3), now() - make_interval(secs => n * 3) + interval '24 hours'
FROM generate_series(1, 50000) AS n;

INSERT INTO jobs (kind, dedupe_key, state, attempts, run_at, lease_owner, lease_until, last_error, created_at, updated_at, finished_at)
SELECT (ARRAY['views.flush', 'outbox.relay', 'retention.run', 'blobs.gc', 'mail.send'])[1 + n % 5],
       NULL,
       CASE WHEN n % 100 < 90 THEN 'done' WHEN n % 100 < 95 THEN 'dead' WHEN n % 100 < 98 THEN 'queued' ELSE 'running' END,
       1, now() - make_interval(secs => n),
       CASE WHEN n % 100 >= 98 THEN 'host:1:abcdef01' END,
       CASE WHEN n % 100 >= 98 THEN now() + interval '1 hour' END,
       CASE WHEN n % 100 BETWEEN 90 AND 94 THEN 'timeout' END,
       now() - make_interval(secs => n), now() - make_interval(secs => n),
       CASE WHEN n % 100 < 95 THEN now() - make_interval(secs => n) END
FROM generate_series(1, 100000) AS n;

ANALYZE blobs, pastes, pins, paste_views, comments, reports, scan_flags, blocked_hashes, api_keys, banned_actors, outbox, mod_audit, idempotency_keys, jobs, job_schedules;
